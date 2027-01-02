// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Operation center in the top bar, or in the sidebar's bottom row where the layout has it
//! (#1793, [`OpsAt`]): a progress ring button that shows while file operations run or just
//! finished, opening a list. State lives in `op_center.rs` (global, shared by all tabs); this only
//! draws.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ListAlignment, ListSizingBehavior, ListState,
    MouseDownEvent, Pixels, SharedString, Size, Stateful, Transformation, Window, anchored,
    deferred, div, prelude::*, px, radians, svg,
};

use super::Explorer;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::click_away;
use crate::layout::Item;
use crate::layout::marks::{self, Mark};
use crate::op_center::{Job, JobState, OpCenter, TitleParts};
use crate::settings::SettingsStore;
use crate::shell::OpProgress;
use crate::theme;
use crate::workspace::TooltipBelowExt as _;

/// As wide as the toasts, so a running job's status line fits beside its Cancel button.
fn panel_w() -> gpui::Pixels {
    crate::theme::width_for_text(360.)
}
fn panel_max_h() -> gpui::Pixels {
    crate::theme::scaled_px(440.)
}
/// How much more readily a job title's name shrinks than the words after it (flex shrink
/// factors): so much that they don't give up even a fraction of a pixel (which would cut their
/// last letter) while the name can still shrink.
const NAME_GIVES_WAY: f32 = 1_000_000.;
/// A job title's name longer than this many characters can shrink to a few letters and "…";
/// a shorter one is about that wide already and keeps its width.
const NAME_KEEPS_CHARS: usize = 6;
/// Length of the spinning arc while the total is unknown (in turns)
const SPINNER_SWEEP: f32 = 0.25;
/// Time for one full turn (ms)
const SPINNER_PERIOD_MS: u128 = 1200;
/// Time between ring frames while it moves: about 30 fps. Each frame redraws the whole window, so
/// the ring doesn't follow the display's refresh rate.
const RING_FRAME: Duration = Duration::from_millis(33);
/// Share of the gap to the real progress the ring covers each frame
const RING_EASE: f32 = 0.35;

/// Where the button is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpsAt {
    /// At the end of the title row, its list under it.
    Title,
    /// In the sidebar's bottom row, its list over it.
    Foot,
}

impl OpsAt {
    /// Where it is now: in the bottom row where the layout has it there, while the sidebar is open.
    /// Collapsed or with nothing in it, the sidebar has no such row, and it is in the title row.
    pub(crate) fn now(cx: &App) -> Self {
        let in_foot = SettingsStore::try_global(cx)
            .is_some_and(|s| crate::layout::foot(&s.read(cx).settings).contains(&Item::Operations));
        if in_foot && !theme::sidebar_collapsed() && !theme::sidebar_gone() {
            Self::Foot
        } else {
            Self::Title
        }
    }

    /// The side of the button, as of those beside it.
    fn side(self) -> Pixels {
        match self {
            Self::Title => theme::h_ctl(),
            Self::Foot => theme::h_row_side(),
        }
    }

    /// How tall the list can be in a window `height` tall: a short one's ends at the window's edge
    /// (and scrolls) rather than being pushed over its own button.
    fn list_room(self, height: Pixels) -> Pixels {
        let taken = match self {
            // Under the button, which is centered in the title row.
            Self::Title => (theme::h_bar() + theme::h_ctl()) / 2.,
            Self::Foot => theme::paper_gap() + theme::h_row_side(),
        };
        panel_max_h()
            .min(height - taken - theme::s_4() - theme::s_8())
            .max(theme::h_ctl() * 2.)
    }

    /// Which way the list comes in from its button, and leaves to it.
    fn nudge(self) -> f32 {
        match self {
            Self::Title => -crate::motion::NUDGE,
            Self::Foot => crate::motion::NUDGE,
        }
    }
}

/// Progress ring state of one Explorer: where the ring is drawn now, and whether its next frame is
/// already scheduled.
#[derive(Default)]
pub(crate) struct RingState {
    shown: Cell<f32>,
    frame_pending: Cell<bool>,
}

impl RingState {
    /// Where to draw the ring for `fraction` (`None`: total unknown, spinning): start and length
    /// in turns, and whether it is still moving (so it needs another frame).
    fn step(&self, fraction: Option<f32>, motion: bool, now_ms: u128) -> (f32, f32, bool) {
        if let Some(fraction) = fraction {
            // Draw a small arc even at the start so it visibly moves.
            let target = fraction.clamp(0.04, 1.);
            let current = self.shown.get();
            // A new job (progress dropped) jumps straight there; otherwise ease toward it.
            let next = if current <= 0. || target < current || !motion {
                target
            } else {
                current + (target - current) * RING_EASE
            };
            let moving = (target - next).abs() > 0.002;
            self.shown.set(if moving { next } else { target });
            (0., self.shown.get(), moving)
        } else {
            self.shown.set(0.);
            let turn = (now_ms % SPINNER_PERIOD_MS) as f32 / SPINNER_PERIOD_MS as f32;
            (turn, SPINNER_SWEEP, motion)
        }
    }

    /// Redraws the Explorer after [`RING_FRAME`], once however often it is asked.
    fn schedule_frame(self: &Rc<Self>, cx: &mut Context<Explorer>) {
        if self.frame_pending.replace(true) {
            return;
        }
        let ring = Rc::clone(self);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RING_FRAME).await;
            ring.frame_pending.set(false);
            // The view may be closed by now; then there is nothing to draw.
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

/// One list row, copied out of the global state so events can be attached while drawing.
struct Row {
    id: u64,
    icon: Icon,
    title: TitleParts,
    detail: String,
    state: JobState,
    fraction: Option<f32>,
    stopping: bool,
    progress: Arc<OpProgress>,
    /// Undo history id, while the operation can still be undone.
    undo: Option<u64>,
    /// Redo stack id, for a finished undo that can still be redone.
    redo: Option<u64>,
    /// A failed job that can be tried again on the failed items.
    retry: bool,
    /// Its card asks to run items as administrator, or waits on the system's prompt (#586).
    admin: Option<crate::op_center::AdminAsk>,
    /// A job that failed on several items: the list of every one, and whether it is open.
    failures: Option<crate::shell::FailureList>,
    /// Waiting in the queue, or for the user's answer: nothing is done yet.
    waits: bool,
    /// Its card offers Pause, or Resume while `true` ([`Job::can_pause`]).
    pause: Option<bool>,
}

impl Row {
    fn of(job: &Job, cx: &App) -> Self {
        Self {
            id: job.id,
            icon: crate::op_center::op_icon(job.verb),
            title: job.title_parts(),
            detail: job.detail(),
            state: job.state.clone(),
            fraction: job.fraction(),
            stopping: job.progress.cancel.load(Ordering::Relaxed),
            progress: Arc::clone(&job.progress),
            undo: job
                .undo
                .filter(|id| crate::explorer::UndoHistory::has(cx, *id)),
            redo: job
                .redo
                .filter(|id| crate::explorer::RedoStack::has(cx, *id)),
            retry: job.retry.is_some(),
            // Approved, it runs like any job.
            admin: job.admin_shown().cloned(),
            failures: job.failures.clone(),
            waits: job.queued() || job.asks(),
            pause: job.can_pause().then(|| job.paused()),
        }
    }
}

/// The progress center's dropdown: whether it is open and its fade out once dismissed. Only
/// this module changes it; tests ask whether it is open and see it fading.
#[derive(Default)]
pub(crate) struct OpsList {
    open: bool,
    /// Just dismissed and fading out (see `motion::Leaving`).
    pub(crate) closing: Option<crate::motion::Leaving<()>>,
    rows: Rows,
}

/// The rows of the list, newest first. Every job since a window opened is there, so only the rows
/// in sight are drawn; they differ in height (an error's text, a list of failed items).
struct Rows {
    list: ListState,
    /// The jobs `list` holds rows for: the newest one's id, and how many.
    of: Cell<(u64, usize)>,
}

impl Default for Rows {
    fn default() -> Self {
        Self {
            // What fits in the panel is measured at once: its height is the rows'.
            list: ListState::new(0, ListAlignment::Top, panel_max_h()),
            of: Cell::new((0, 0)),
        }
    }
}

impl Rows {
    /// Takes in the jobs that came and went since the last time it was drawn.
    fn follow(&self, jobs: &[Job]) {
        let newest = jobs.last().map_or(0, |job| job.id);
        let (known, count) = self.of.replace((newest, jobs.len()));
        if (known, count) == (newest, jobs.len()) {
            return;
        }
        let came = jobs.iter().rev().take_while(|job| job.id != known).count();
        if count + came != jobs.len() {
            self.list.reset(jobs.len());
            return;
        }
        let top = self.list.logical_scroll_top();
        self.list.splice(0..0, came);
        // Read further down, it stays where it is; at the top, the new ones come into sight.
        if top.item_ix == 0 && top.offset_in_item == px(0.) {
            self.list.scroll_to(top);
        }
    }
}

impl OpsList {
    /// The list is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.open
    }
}

impl Explorer {
    /// The top bar's ring for the jobs running: its start and length, and whether all of them are
    /// `paused`. Then it stands still, grey, where they got to, as their bars do.
    fn header_ring(
        &self,
        paused: bool,
        overall: Option<f32>,
        cx: &mut Context<Self>,
    ) -> (f32, f32, bool) {
        let overall = overall.or_else(|| paused.then_some(0.));
        let (start, sweep) = self.ring_frame(overall, cx);
        (start, sweep, paused)
    }

    /// The ring's start and length for this frame (`overall`: progress, `None` while unknown),
    /// scheduling the next frame while it moves.
    fn ring_frame(&self, overall: Option<f32>, cx: &mut Context<Self>) -> (f32, f32) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let (start, sweep, moving) = self.ring.step(overall, crate::motion::enabled(), now_ms);
        if moving {
            self.ring.schedule_frame(cx);
        }
        (start, sweep)
    }

    /// Opens or closes the list from its button; closing it there fades it out.
    pub(crate) fn toggle_ops(&mut self, cx: &mut Context<Self>) {
        if !self.close_ops(cx) {
            self.open_ops(cx);
        }
    }

    /// Opens the list (its button, or a click on the progress toast).
    pub(super) fn open_ops(&mut self, cx: &mut Context<Self>) {
        self.ops_list = OpsList {
            open: true,
            ..OpsList::default()
        };
        OpCenter::mark_seen(cx);
        cx.notify();
    }

    /// Dismisses the list (its button, a click outside, or Esc in the sidebar): it fades out.
    /// Returns whether it was open.
    pub(crate) fn close_ops(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.ops_list.open) {
            return false;
        }
        // What ended while it was open was seen there.
        OpCenter::mark_seen(cx);
        crate::motion::Leaving::start(self, (), |this| &mut this.ops_list.closing, cx);
        cx.notify();
        true
    }

    /// The button plus its open list where it is `at`, with the line a screen reader is told of the
    /// jobs ([`crate::op_news`]); takes no space when there are no jobs, or when it is in the other
    /// place. `dress` adds what the button has there. While the layout editor is open it is always
    /// drawn, to be moved, and the title row keeps its room when it isn't there.
    pub(crate) fn render_op_center(
        &self,
        at: OpsAt,
        dress: impl FnOnce(Stateful<Div>) -> AnyElement,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if OpsAt::now(cx) != at {
            return (at == OpsAt::Title && marks::on()).then(|| {
                marks::mark(div().flex_none().size(at.side()), Mark::TitleOps).into_any_element()
            });
        }
        let button = self.op_center_and_list(at, dress, viewport, cx)?;
        let (turn, line) = OpCenter::news(cx).unzip();
        Some(
            div()
                .id("op-news")
                // For the line to be in: the button and the list have names of their own.
                .role(gpui::Role::Group)
                .flex_none()
                .a11y_announce_each(turn.unwrap_or(0), || line)
                .child(button)
                .into_any_element(),
        )
    }

    fn op_center_and_list(
        &self,
        at: OpsAt,
        dress: impl FnOnce(Stateful<Div>) -> AnyElement,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let jobs = OpCenter::jobs(cx);
        if jobs.is_empty() && !marks::on() {
            return None;
        }
        let running: Vec<&Job> = jobs.iter().filter(|job| job.running()).collect();
        // Several running: ring shows the average; any unknown total makes it spin.
        let overall = running
            .iter()
            .map(|job| job.fraction())
            .sum::<Option<f32>>()
            .map(|sum| sum / running.len().max(1) as f32);
        let paused = running.iter().all(|job| job.can_pause() && job.paused());
        // A card asking about permission waits on the user: the button keeps a dot until then.
        let unseen = OpCenter::unseen(cx).or_else(|| OpCenter::asking_admin(cx).then_some(false));
        let open = self.ops_list.is_open();
        let tip = if running.is_empty() {
            t!("ops.center_title").into_owned()
        } else {
            t!("ops.center_running", count = running.len()).into_owned()
        };
        let busy = !running.is_empty();
        // Speed next to the ring (first running job with a known speed); the bottom row's buttons
        // are icons, and the list says it.
        let speed = (at == OpsAt::Title)
            .then(|| running.iter().rev().find_map(|job| job.speed_text()))
            .flatten();
        let ring = busy.then(|| self.header_ring(paused, overall, cx));
        let button = button(at, ring, unseen, open, tip, speed, cx);
        let button = dress(marks::mark(button, Mark::Item(Item::Operations)));
        let max_h = at.list_room(viewport.height);
        if !open {
            let Some(ghost) = &self.ops_list.closing else {
                return Some(button);
            };
            let panel = crate::motion::leave(
                panel(&self.ops_list.rows, max_h, cx),
                ghost.id("op-center-leave"),
                0.,
                at.nudge(),
            );
            return Some(Self::op_center_with(at, button, None, panel));
        }
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.close_ops(cx);
        });
        let scrim = click_away("op-center-scrim", viewport, close).with_priority(1);
        let panel = crate::motion::appear(
            panel(&self.ops_list.rows, max_h, cx),
            "op-center-appear",
            0.,
            at.nudge(),
        );
        Some(Self::op_center_with(at, button, Some(scrim), panel))
    }

    /// The button with its list (open, or fading out) under it, right-aligned, or over it where it
    /// is in the bottom row; kept inside the window. `scrim` closes it on a click elsewhere.
    fn op_center_with(
        at: OpsAt,
        button: AnyElement,
        scrim: Option<gpui::Deferred>,
        panel: AnyElement,
    ) -> AnyElement {
        let away = at.side() + theme::s_4();
        let (place, corner) = match at {
            OpsAt::Title => (div().top(away).right_0(), gpui::Anchor::TopRight),
            OpsAt::Foot => (div().bottom(away).left_0(), gpui::Anchor::BottomLeft),
        };
        let flyout = deferred(
            anchored()
                .anchor(corner)
                .snap_to_window_with_margin(theme::s_8())
                .child(panel),
        )
        .with_priority(2);
        div()
            .relative()
            .flex_none()
            .child(button)
            .children(scrim)
            .child(place.absolute().child(flyout))
            .into_any_element()
    }
}

/// The button: a ring while running (`ring`: its start and length in turns, and whether every
/// job running is paused, which greys it as their bars are), a check when done, and a dot if
/// something worth a look ended while the list was closed ([`OpCenter::unseen`]).
fn button(
    at: OpsAt,
    ring: Option<(f32, f32, bool)>,
    unseen: Option<bool>,
    open: bool,
    tip: String,
    speed: Option<String>,
    cx: &mut Context<Explorer>,
) -> gpui::Stateful<gpui::Div> {
    let busy = ring.is_some();
    div()
        .id("op-center")
        .debug_selector(|| "op-center".to_owned())
        .a11y_button(tip.clone())
        .map(|d| match at {
            OpsAt::Title => d.a11y_open_close(open, cx.entity().downgrade(), |this, _, cx| {
                this.toggle_ops(cx);
            }),
            // The sidebar's keys open and close it (`Sidebar::foot_ops`).
            OpsAt::Foot => d.aria_expanded(open),
        })
        .relative()
        .h(at.side())
        .min_w(at.side())
        .px(if speed.is_some() { theme::s_8() } else { px(0.) })
        .gap(theme::s_6())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::r_8())
        .cursor_pointer()
        .when(open, |d| d.bg(theme::wash_strong()))
        .hover(|s| s.bg(theme::wash_strong()))
        .children(speed.filter(|_| busy).map(|speed| {
            div()
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .child(speed)
        }))
        .child(if let Some((start, sweep, paused)) = ring {
            self::ring(start, sweep, paused).into_any_element()
        } else {
            svg()
                .path(Icon::History.path())
                .size(theme::icon())
                .text_color(theme::text_muted())
                .into_any_element()
        })
        // Dot in the top-right (red if anything failed)
        .children(unseen.filter(|_| !open).map(|failed| {
            div()
                .absolute()
                .top(theme::s_4())
                .right(theme::s_4())
                .size(theme::s_6())
                .rounded(theme::R_FULL)
                .bg(if failed {
                    theme::danger()
                } else {
                    theme::signal()
                })
        }))
        // No tooltip while its list is open: it would sit on top of it.
        .when(!open, |d| match at {
            OpsAt::Title => d.tooltip_below(tip),
            OpsAt::Foot => d.tooltip(crate::workspace::tooltip(tip)),
        })
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.toggle_ops(cx);
        }))
}

/// The open list: the header (title, "Pause queue", "Clear finished"), a hairline, then one row
/// per job (newest first) with a hairline between rows. The header and the rows share one inset,
/// so their left and right edges line up. A list too long for `max_h` scrolls under its header.
fn panel(
    rows: &Rows,
    max_h: gpui::Pixels,
    cx: &mut Context<Explorer>,
) -> gpui::Stateful<gpui::Div> {
    let jobs = OpCenter::jobs(cx);
    rows.follow(jobs);
    let any_finished = jobs.iter().any(|job| !job.state.unfinished());
    let any_running = jobs.iter().any(Job::running);
    let paused = crate::op_queue::paused();
    let row_w = panel_w() - theme::s_8() * 2.;
    let list = gpui::list(
        rows.list.clone(),
        cx.processor(move |_, ix: usize, _, cx| {
            let Some(row) = OpCenter::jobs(cx).iter().rev().nth(ix) else {
                return gpui::Empty.into_any_element();
            };
            let row = Row::of(row, cx);
            div()
                // The list asks how tall a row is before it knows how wide it is.
                .w(row_w)
                .flex()
                .flex_col()
                .when(ix > 0, |d| d.child(rule(format!("op-center-rule-{ix}"))))
                .child(job_row(ix, row, cx))
                .into_any_element()
        }),
    )
    .with_sizing_behavior(ListSizingBehavior::Infer);
    div()
        .id("op-center-panel")
        .debug_selector(|| "op-center-panel".to_owned())
        .a11y(gpui::Role::List, t!("ops.center_title"))
        .occlude()
        .w(panel_w())
        .max_h(max_h)
        .p(theme::s_8())
        .flex()
        .flex_col()
        .rounded(theme::r_12())
        .bg(theme::overlay())
        .shadow(theme::elev_3())
        .text_size(theme::fs_14())
        .text_color(theme::text())
        .child(header(any_running || paused, paused, any_finished, cx))
        .child(rule("op-center-header-rule".to_owned()).my(theme::s_4()))
        .child(list)
}

/// The title with the queue's buttons. They are always both there, greyed out while they have
/// nothing to act on, so the header reads the same whatever the list holds. When a language's
/// labels don't fit beside the title, the buttons move to a line of their own below it, kept at
/// the right edge.
fn header(
    can_pause: bool,
    paused: bool,
    any_finished: bool,
    cx: &mut Context<Explorer>,
) -> impl IntoElement {
    div()
        .debug_selector(|| "op-center-header".to_owned())
        .flex_none()
        .min_h(theme::h_ctl())
        .px(theme::s_8())
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(theme::s_8())
        .gap_y(theme::s_4())
        .child(
            div()
                .flex_auto()
                .min_w_0()
                .truncate()
                .font_weight(theme::FW_STRONG)
                .child(t!("ops.center_title").into_owned()),
        )
        .child(
            div()
                .debug_selector(|| "op-center-header-actions".to_owned())
                .ml_auto()
                .flex()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(theme::s_4())
                .child(pause_button(can_pause, paused, cx))
                .child(clear_button(any_finished, cx)),
        )
}

/// The hairline under the header and between two jobs, inset like the rows' content.
fn rule(selector: String) -> gpui::Div {
    div()
        .debug_selector(move || selector)
        .flex_none()
        .mx(theme::s_8())
        .h(px(1.))
        .bg(theme::line())
}

/// One job (`ix`: its place in the list): the icon, then the title, status line and progress
/// bar, then its button (Cancel, with Pause before it while it runs; Retry, Undo or Redo) or a
/// check. The icon and the buttons are centered on the text between them, so they sit with the
/// job rather than on its first line.
#[expect(
    clippy::too_many_lines,
    reason = "one job row: icon, text, bar and each button, read top to bottom"
)]
fn job_row(ix: usize, mut row: Row, cx: &mut Context<Explorer>) -> AnyElement {
    if let Some(ask) = row.admin.take() {
        return admin_row(ix, row, &ask, cx);
    }
    let unfinished = row.state.unfinished();
    let failed = matches!(row.state, JobState::Failed(_));
    let trailing = match &row.state {
        JobState::Running if !row.stopping => Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(theme::s_4())
                .children(
                    row.pause
                        .map(|paused| pause_job_button(ix, &row, paused, cx)),
                )
                .child(cancel_button(ix, &row, cx))
                .into_any_element(),
        ),
        // Failed on some items: Retry those (what was done, if anything, stays undoable via
        // Ctrl+Z).
        JobState::Failed(_) if row.retry => Some(retry_button(ix, row.id, cx)),
        // Finished and still undoable: Undo, the same as Ctrl+Z but for this operation.
        _ if row.undo.is_some() => row.undo.map(|undo| undo_button(ix, row.id, undo, cx)),
        // A finished undo that can still be redone: Redo, the same as Ctrl+Y.
        _ if row.redo.is_some() => row.redo.map(|redo| redo_button(ix, row.id, redo, cx)),
        JobState::Done { .. } => Some(
            svg()
                .path(Icon::Check.path())
                .size(theme::icon())
                .flex_none()
                .text_color(theme::text_subtle())
                .into_any_element(),
        ),
        _ => None,
    };
    let tint = if failed {
        theme::danger()
    } else {
        theme::text_muted()
    };
    let failures = row.failures.take().filter(|_| failed);
    let job = usize::try_from(row.id).unwrap_or(0);
    div()
        .id(("op-center-job", usize::try_from(row.id).unwrap_or(0)))
        .debug_selector(move || format!("op-center-row-{ix}"))
        .a11y_lazy(gpui::Role::ListItem, || {
            crate::a11y::item_label(&row.title.text(), &[&row.detail])
        })
        .flex_none()
        .px(theme::s_8())
        .py(theme::s_8())
        .flex()
        .items_center()
        .gap(theme::s_8())
        .rounded(theme::r_8())
        .hover(|s| s.bg(theme::wash()))
        .child(
            svg()
                .debug_selector(move || format!("op-center-row-{ix}-icon"))
                .path(row.icon.path())
                .size(theme::icon())
                .flex_none()
                .text_color(tint),
        )
        .child(
            div()
                .debug_selector(move || format!("op-center-row-{ix}-text"))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .child(title_line(ix, row.title))
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .line_clamp(3)
                        .text_color(tint)
                        .child(row.detail),
                )
                .when_some(failures, |d, list| {
                    d.child(failures_toggle(ix, job, &list, cx))
                        .when(list.open, |d| d.child(failures_list(job, &list)))
                })
                .when(unfinished, |d| {
                    d.child(
                        div()
                            .id("op-center-progress")
                            .a11y_progress(row.fraction)
                            .h(theme::s_4())
                            .w_full()
                            .rounded(theme::R_FULL)
                            .bg(theme::line())
                            .overflow_hidden()
                            // Queued or asking: an empty track, nothing is happening yet.
                            .when(!row.waits, |d| {
                                d.child(
                                    div()
                                        .debug_selector(move || format!("op-{job}-bar"))
                                        .h_full()
                                        .rounded(theme::R_FULL)
                                        // Paused: grey, standing still where it got to.
                                        .bg(if row.pause == Some(true) {
                                            theme::text_subtle()
                                        } else {
                                            theme::signal()
                                        })
                                        .w(gpui::relative(row.fraction.unwrap_or(0.3))),
                                )
                            }),
                    )
                }),
        )
        .children(trailing)
        .into_any_element()
}

/// "Show all 12" under a failed row's summary, which opens the list of every failed item.
fn failures_toggle(
    ix: usize,
    job: usize,
    list: &crate::shell::FailureList,
    cx: &mut Context<Explorer>,
) -> AnyElement {
    let label = if list.open {
        t!("toast.failures_hide")
    } else {
        t!("toast.failures_show", count = list.lines.len())
    }
    .into_owned();
    text_button(
        ("op-center-failures", job),
        label.clone(),
        true,
        cx.listener(move |_, _: &ClickEvent, _, cx| {
            OpCenter::toggle_failures(cx, job as u64);
            cx.notify();
        }),
    )
    .debug_selector(move || format!("op-center-failures-{ix}"))
    .a11y_button(label)
    .self_start()
    .into_any_element()
}

/// Every failed item of a row, name and reason each; it scrolls when the list is long.
fn failures_list(job: usize, list: &crate::shell::FailureList) -> AnyElement {
    div()
        .id(("op-center-failure-list", job))
        .max_h(crate::theme::scaled_px(160.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme::s_2())
        .text_size(theme::fs_12())
        .text_color(theme::text_muted())
        .children(list.lines.iter().map(|line| div().child(line.clone())))
        .into_any_element()
}

/// A job's title on one line. When it doesn't fit, a long name gives way to "…" first, down to
/// `theme::s_32()` (a few letters); then the words between the name and the count do (a long
/// "and others to Recycle Bin"). The operation before the name, and the count with what follows
/// it, never shrink, so "(4 items)" always shows.
fn title_line(ix: usize, title: TitleParts) -> impl IntoElement {
    let TitleParts {
        before,
        name,
        between,
        tail,
    } = title;
    // A short name keeps its width: a minimum wider than the name would leave a gap after it.
    let long_name = name.chars().count() > NAME_KEEPS_CHARS;
    // No subject yet: the operation is the whole title and is cut short like one.
    let only_op = name.is_empty() && between.is_empty() && tail.is_empty();
    let piece = |text: String| (!text.is_empty()).then(|| div().child(text));
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .flex()
        .children(piece(before).map(|d| {
            if only_op {
                d.min_w_0().truncate()
            } else {
                d.flex_none()
            }
        }))
        .children(piece(name).map(|d| {
            let d = d.debug_selector(move || format!("op-center-row-{ix}-name"));
            if long_name {
                d.flex_shrink(NAME_GIVES_WAY)
                    .min_w(theme::s_32())
                    .truncate()
            } else {
                d.flex_none()
            }
        }))
        .children(piece(between).map(|d| d.min_w_0().truncate()))
        .children(piece(tail).map(|d| {
            d.debug_selector(move || format!("op-center-row-{ix}-count"))
                .flex_none()
        }))
}

/// A quiet text button (Cancel, Undo, Pause queue): a subtle button, the same in the header and
/// the rows. Greyed out and inert unless `enabled`.
fn text_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    crate::components::Button::new(id, label)
        .variant(crate::components::ButtonVariant::Subtle)
        .disabled(!enabled)
        .into_div()
        .when(enabled, |d| d.on_click(on_click))
}

/// "Clear finished": removes the finished jobs from the list.
fn clear_button(enabled: bool, cx: &mut Context<Explorer>) -> AnyElement {
    text_button(
        "op-center-clear",
        t!("ops.center_clear").into_owned(),
        enabled,
        cx.listener(|this, _: &ClickEvent, _, cx| {
            OpCenter::clear_finished(cx);
            // Nothing left in the list once everything is cleared, so close it.
            if OpCenter::jobs(cx).is_empty() {
                this.ops_list.open = false;
            }
            cx.notify();
        }),
    )
    .debug_selector(|| "op-center-clear".to_owned())
    .a11y_button(t!("ops.center_clear"))
    .a11y_disabled(!enabled)
    .into_any_element()
}

/// "Cancel" on a running (or queued) row.
fn cancel_button(ix: usize, row: &Row, cx: &mut Context<Explorer>) -> AnyElement {
    let progress = Arc::clone(&row.progress);
    text_button(
        ("op-center-cancel", usize::try_from(row.id).unwrap_or(0)),
        t!("toast.cancel").into_owned(),
        true,
        cx.listener(move |_, _: &ClickEvent, _, cx| {
            // A paused job wakes up to stop.
            progress.request_cancel();
            // A queued job leaves the line right away.
            crate::op_queue::wake();
            cx.notify();
        }),
    )
    .debug_selector(move || format!("op-center-action-{ix}"))
    .a11y_button(t!("toast.cancel"))
    .into_any_element()
}

/// Pause on a running row, before its Cancel, or Resume while it is `paused`: a word, as Cancel
/// and Retry are, and as on the job's toast.
fn pause_job_button(ix: usize, row: &Row, paused: bool, cx: &mut Context<Explorer>) -> AnyElement {
    let progress = Arc::clone(&row.progress);
    let label = if paused {
        t!("ops.resume")
    } else {
        t!("ops.pause")
    };
    let id = usize::try_from(row.id).unwrap_or(0) * 2 + usize::from(paused);
    text_button(
        ("op-center-hold", id),
        label.into_owned(),
        true,
        cx.listener(move |_, _: &ClickEvent, _, cx| {
            OpCenter::set_paused(cx, &progress, !paused);
            cx.notify();
        }),
    )
    .debug_selector(move || format!("op-center-row-{ix}-pause"))
    .into_any_element()
}

/// "Retry" on a failed row: runs the operation again on the items that failed.
fn retry_button(ix: usize, row: u64, cx: &mut Context<Explorer>) -> AnyElement {
    text_button(
        ("op-center-retry", usize::try_from(row).unwrap_or(0)),
        t!("toast.retry").into_owned(),
        true,
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            if let Some(op) = OpCenter::take_retry(cx, row) {
                this.retry_op(op, cx);
            }
        }),
    )
    .debug_selector(move || format!("op-center-action-{ix}"))
    .a11y_button(t!("toast.retry"))
    .into_any_element()
}

/// A job whose card asks to run items as administrator (#586), the same as its toast: the UAC
/// shield, the sentence naming what and where, and under it how many items wait (or the item's
/// name) or that the system's prompt waits; Continue (and Skip, for several items) while it asks.
/// Neutral, not red: it asks, it isn't a failure yet.
fn admin_row(
    ix: usize,
    row: Row,
    ask: &crate::op_center::AdminAsk,
    cx: &mut Context<Explorer>,
) -> AnyElement {
    let sentence = super::elevate::card_sentence(ask);
    let status = super::elevate::status(ask);
    let label = crate::a11y::item_label(&sentence, &[&status]);
    let names_item = ask.phase == crate::op_center::AdminPhase::Asking && ask.of <= 1;
    let id = row.id;
    let job = usize::try_from(id).unwrap_or(0);
    let answers = ask.asks().then(|| {
        div()
            .ml_auto()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_4())
            .child(
                crate::components::Button::new(
                    ("op-center-continue", job),
                    t!("elevate.continue").into_owned(),
                )
                .variant(crate::components::ButtonVariant::Primary)
                .uac_shield()
                .selector(format!("op-center-action-{ix}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.continue_admin(id, cx);
                })),
            )
            .when(ask.of > 1, |d| {
                d.child(
                    crate::components::Button::new(
                        ("op-center-skip", job),
                        t!("elevate.skip").into_owned(),
                    )
                    .selector(format!("op-center-skip-{ix}"))
                    // Skip: the items stay as they are, and the job is the failure it was.
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        OpCenter::decline_admin(cx, id);
                        cx.notify();
                    })),
                )
            })
    });
    div()
        .id(("op-center-job", job))
        .debug_selector(move || format!("op-center-row-{ix}"))
        .a11y_lazy(gpui::Role::ListItem, move || label)
        .flex_none()
        .px(theme::s_8())
        .py(theme::s_8())
        .flex()
        .items_start()
        .gap(theme::s_8())
        .rounded(theme::r_8())
        .hover(|s| s.bg(theme::wash()))
        .child(
            div()
                .debug_selector(move || format!("op-center-row-{ix}-icon"))
                .pt(theme::s_2())
                .child(crate::components::uac_shield(theme::icon())),
        )
        .child(
            // Like the toast's card: the whole sentence, then its line with the answers beside it
            // (under it, at the right, when the two don't fit).
            div()
                .debug_selector(move || format!("op-center-row-{ix}-text"))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .child(div().child(sentence))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(theme::s_8())
                        .gap_y(theme::s_4())
                        .child(
                            div()
                                .when(names_item, gpui::Styled::flex_1)
                                .when(!names_item, gpui::Styled::flex_auto)
                                .min_w_0()
                                .text_size(theme::fs_12())
                                .text_color(theme::text_muted())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_middle()
                                .child(status),
                        )
                        .children(answers),
                ),
        )
        .into_any_element()
}

/// "Undo" on a finished row: undoes that operation like Ctrl+Z would, even if newer ones exist.
fn undo_button(ix: usize, row: u64, undo: u64, cx: &mut Context<Explorer>) -> AnyElement {
    text_button(
        ("op-center-undo", usize::try_from(row).unwrap_or(0)),
        t!("toast.undo").into_owned(),
        true,
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.undo_op(undo, cx);
        }),
    )
    .debug_selector(move || format!("op-center-action-{ix}"))
    .a11y_button(t!("toast.undo"))
    .into_any_element()
}

/// "Redo" on a finished undo: redoes that operation like Ctrl+Y would.
fn redo_button(ix: usize, row: u64, redo: u64, cx: &mut Context<Explorer>) -> AnyElement {
    text_button(
        ("op-center-redo", usize::try_from(row).unwrap_or(0)),
        t!("toast.redo").into_owned(),
        true,
        cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.redo_op(redo, cx);
        }),
    )
    .debug_selector(move || format!("op-center-action-{ix}"))
    .a11y_button(t!("toast.redo"))
    .into_any_element()
}

/// "Pause queue" / "Resume": holds jobs that haven't started. Pause only matters while something
/// is running or waiting (`enabled`), or to resume. A running job can't be paused halfway
/// (Windows' copy engine), so the tooltip says that it finishes first.
fn pause_button(enabled: bool, paused: bool, cx: &mut Context<Explorer>) -> AnyElement {
    let label = if paused {
        t!("ops.queue_resume")
    } else {
        t!("ops.queue_pause")
    };
    text_button(
        "op-center-pause",
        label.into_owned(),
        enabled,
        cx.listener(move |_, _: &ClickEvent, _, cx| {
            crate::op_queue::set_paused(!paused);
            cx.notify();
        }),
    )
    .debug_selector(|| "op-center-pause".to_owned())
    .a11y_toggle(t!("ops.queue_pause"), paused)
    .aria_description(t!("ops.queue_pause_tip").into_owned())
    .a11y_disabled(!enabled)
    .when(paused, |d| d.text_color(theme::text()))
    .tooltip_below(t!("ops.queue_pause_tip").into_owned())
    .into_any_element()
}

/// Ring: a thin track with the done portion on top, or a short spinning arc while the total is
/// unknown. Both are SVG layers (see `assets::ring_arc`), drawn as sprites: vector paths would
/// need a window-sized multisampled texture each frame.
fn ring(start: f32, sweep: f32, paused: bool) -> impl IntoElement {
    let layer = |path: SharedString| {
        svg()
            .absolute()
            .top_0()
            .left_0()
            .size(theme::icon())
            .path(path)
    };
    div()
        .relative()
        .flex_none()
        .size(theme::icon())
        .child(layer(crate::assets::RING_TRACK.into()).text_color(theme::line_strong()))
        .child(
            layer(crate::assets::ring_arc(sweep).into())
                .text_color(if paused {
                    theme::text_subtle()
                } else {
                    theme::signal()
                })
                .with_transformation(Transformation::rotate(radians(
                    start * std::f32::consts::TAU,
                ))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_eases_toward_progress_and_then_rests() {
        let ring = RingState::default();
        // A new job starts where its progress is.
        assert_eq!(ring.step(Some(0.5), true, 0), (0., 0.5, false));
        // Progress moves on: the ring follows over a few frames, then stops asking for them.
        let (_, first, moving) = ring.step(Some(0.9), true, 0);
        assert!(moving && first > 0.5 && first < 0.9, "{first}");
        let mut frames = 1;
        while ring.step(Some(0.9), true, 0).2 {
            frames += 1;
            assert!(frames < 30, "the ring never settles");
        }
        assert_eq!(ring.step(Some(0.9), true, 0), (0., 0.9, false));
    }

    #[test]
    fn without_motion_the_ring_jumps_and_never_animates() {
        let ring = RingState::default();
        ring.step(Some(0.2), false, 0);
        assert_eq!(ring.step(Some(0.7), false, 0), (0., 0.7, false));
        assert!(!ring.step(None, false, 300).2, "the spinner stands still");
    }

    #[test]
    fn the_spinner_turns_with_time() {
        let ring = RingState::default();
        let (at_0, sweep, moving) = ring.step(None, true, 0);
        assert!(moving);
        assert_eq!(sweep, SPINNER_SWEEP);
        let (quarter, ..) = ring.step(None, true, SPINNER_PERIOD_MS / 4);
        assert!((quarter - at_0 - 0.25).abs() < 1e-6, "{quarter}");
    }
}
