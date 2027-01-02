// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What a screen reader is told of long file operations.
//!
//! A copy that is done says so nowhere but in the list of operations. So a job that takes a while
//! is read out once under way and once when it is done. How far it got in between is on its
//! progress bars, which a screen reader tells as its own settings say: read out here too, one
//! heard it twice. The end of a copy or move from the shelf is read out however short it was
//! (#2203): its items come from several folders, so the count is how one knows that all of them
//! arrived. Nothing is read out while another program is in front: that a job ended is a
//! notification then (`OpCenter::notify_ended`). The line is drawn, invisibly, beside the
//! operation center's button (`explorer/op_view.rs`).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::op_center::{Job, JobState, MAKE_ROOM};

/// A job shorter than this isn't read out: its files show up in the list by then.
const LONG: Duration = Duration::from_secs(5);
/// A line older than this is no longer drawn: a pane shown later would have it read out late.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct OpNews {
    /// Another program is in front.
    away: bool,
    /// The running jobs that were news already, read out or not.
    told: HashSet<u64>,
    /// The running jobs whose end is read out in any case.
    expected: HashSet<u64>,
    /// How many lines there were; the same text again is a new line.
    turn: usize,
    last: Option<(Instant, String)>,
}

impl OpNews {
    /// Whether another program is in front from now on.
    pub(crate) const fn set_away(&mut self, away: bool) {
        self.away = away;
    }

    /// From each poll of the jobs: reads out those that take a while, once.
    pub(crate) fn progress(&mut self, jobs: &[Job], now: Instant) {
        self.told
            .retain(|id| jobs.iter().any(|job| job.id == *id && job.running()));
        for job in jobs.iter().filter(|job| job.moving()) {
            if now.duration_since(job.started) >= LONG && self.told.insert(job.id) {
                self.say(job, &job.spoken_progress(), now);
            }
        }
    }

    /// The end of job `id` is read out in any case.
    pub(crate) fn expect(&mut self, id: u64) {
        self.expected.insert(id);
    }

    /// `job` ended. Reads out that a long one, or one that is waited for, is done; a failure and a
    /// delete have a toast that is read out, whoever cancelled knows, and nobody waits for room in
    /// the Recycle Bin.
    pub(crate) fn finished(&mut self, job: &Job, now: Instant) {
        let told = self.told.remove(&job.id) | self.expected.remove(&job.id);
        let JobState::Done { took } = job.state else {
            return;
        };
        let quiet = matches!(job.verb, "op.recycle" | MAKE_ROOM);
        if (told || took >= LONG) && !quiet {
            self.say(job, &job.detail(), now);
        }
    }

    fn say(&mut self, job: &Job, what: &str, now: Instant) {
        if self.away {
            return;
        }
        let line = t!(
            "toast.op_detail",
            op = job.title_parts().text(),
            detail = what
        );
        self.turn += 1;
        self.last = Some((now, line.into_owned()));
    }

    /// The line to read out, with its number, while it is news.
    pub(crate) fn line(&self) -> Option<(usize, &str)> {
        self.last
            .as_ref()
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, line)| (self.turn, line.as_str()))
    }
}
