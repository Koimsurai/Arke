// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The Age column (#1512): how long ago each item was modified, on a color that goes from new to
//! old and fades toward the next column.
//!
//! The texts change by themselves as time goes by. They go by the minute, so a list draws again
//! once a minute at most, and only when a row on it reads differently then ([`Ages`]).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arke_core::Entry;
use gpui::{
    AnyElement, Context, IntoElement, Pixels, SharedString, Task, div, linear_color_stop,
    linear_gradient, prelude::*,
};

use super::super::{Explorer, layout};
use super::text_div;
use crate::ago::Age;
use crate::prefs::Col;
use crate::theme;

/// The minute the ages go by.
fn this_minute() -> SystemTime {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    UNIX_EPOCH + Duration::from_secs(secs - secs % 60)
}

/// How old something modified at `then` is at `now`. Nothing for a time still to come, but for one
/// within the minute gone by since `now`.
fn age_at(now: SystemTime, then: Option<SystemTime>) -> Option<Duration> {
    let then = then?;
    match now.duration_since(then) {
        Ok(age) => Some(age),
        Err(ahead) if ahead.duration() < Duration::from_secs(60) => Some(Duration::ZERO),
        Err(_) => None,
    }
}

/// `left` up to the end of its last minute.
fn minutes_up(left: Duration) -> Duration {
    Duration::from_secs(60) * u32::try_from(left.as_millis().div_ceil(60_000)).unwrap_or(u32::MAX)
}

/// When the ages drawn have to be drawn again.
#[derive(Default)]
pub(super) struct Ages {
    waits: Option<(SystemTime, Task<()>)>,
}

impl Explorer {
    /// What `entry`'s Age cell shows.
    pub(super) fn age_text(entry: &Entry) -> SharedString {
        age_at(this_minute(), entry.modified).map_or_default(|age| Age::of(age).0.text().into())
    }

    /// `entry`'s Age cell. The color starts where the gap before the column does, so the text
    /// stands in it and in line with the header.
    pub(super) fn age_cell(&self, entry: &Entry, width: Pixels) -> AnyElement {
        let text = text_div(Col::Age, width, Self::age_text(entry)).text_color(theme::text());
        let Some(age) = age_at(this_minute(), entry.modified) else {
            return text.into_any_element();
        };
        let color = theme::age_wash(age.as_secs_f32());
        div()
            .relative()
            .h_full()
            .w(width)
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .debug_selector(|| "age-wash".to_owned())
                    .absolute()
                    .left(-layout::col_gap())
                    .right_0()
                    .top(self.row_height() / 8.)
                    .bottom(self.row_height() / 8.)
                    .rounded(theme::r_4())
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(color, 0.),
                        linear_color_stop(theme::age_wash_end(color), 1.),
                    )),
            )
            .child(text)
            .into_any_element()
    }

    /// The rows of `drawn` show their ages: they are drawn again in the minute the first of them
    /// reads differently.
    pub(in crate::explorer) fn watch_ages<'a>(
        &mut self,
        drawn: impl Iterator<Item = &'a Entry>,
        cx: &mut Context<Self>,
    ) {
        if !self.col_shown(Col::Age) {
            return;
        }
        let now = this_minute();
        let next = drawn
            .filter_map(|entry| age_at(now, entry.modified))
            .map(|age| Age::of(age).1)
            .min();
        let Some(left) = next else { return };
        let at = now + minutes_up(left);
        let waits = self.details.ages.waits.as_ref();
        if waits.is_some_and(|(until, _)| *until == at) {
            return;
        }
        let wait = at.duration_since(SystemTime::now()).unwrap_or_default();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.details.ages.waits = None;
                cx.notify();
            });
        });
        self.details.ages.waits = Some((at, task));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file just saved is a little newer than the minute the ages go by; one dated later than
    /// that says nothing.
    #[test]
    fn a_time_to_come_has_no_age() {
        let now = UNIX_EPOCH + Duration::from_mins(1_000);
        let at = |ahead: u64| age_at(now, Some(now + Duration::from_secs(ahead)));
        assert_eq!(at(0), Some(Duration::ZERO));
        assert_eq!(at(59), Some(Duration::ZERO));
        assert_eq!(at(60), None);
        assert_eq!(age_at(now, None), None);
        let before = now - Duration::from_secs(90);
        assert_eq!(age_at(now, Some(before)), Some(Duration::from_secs(90)));
    }

    #[test]
    fn a_wait_ends_with_a_minute() {
        let up = |millis| minutes_up(Duration::from_millis(millis)).as_secs();
        assert_eq!([up(1), up(60_000), up(60_001)], [60, 60, 120]);
    }
}
