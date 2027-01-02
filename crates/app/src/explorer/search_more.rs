// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The rest of a search's results, when more match than are listed (D#1052, D#2386).
//!
//! A search lists the first of its matches, so that results come at once however many there are.
//! Drawn to within a screen of its end, the list asks for twice as many as it has, which go on
//! after them: nothing listed moves. What is meant for all of them ("Select all", "Invert
//! selection", End) asks for the rest at once and is done when that is there ([`Then`]).

use std::ops::Range;

use arke_core::rank;
use arke_core::search::{self, Listing};
use gpui::Context;

use super::{Explorer, Landing};

/// What is done once every match is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    SelectAll,
    Invert,
    /// End, with Shift or Ctrl as the landing says.
    Last(Landing),
}

/// How many hits a search was asked for, and what waits for all of them.
#[derive(Debug, Default)]
pub(super) struct Asked {
    /// At most this many, the first ones.
    pub(super) upto: usize,
    /// Dropped when the user picks something else first, and with the query.
    pub(super) then: Option<Then>,
}

impl Explorer {
    /// A new query lists its first matches again.
    pub(super) fn list_first_hits(&mut self) {
        self.search.asked = Asked {
            upto: if !self.search.global {
                search::FIRST_HITS
            } else if self.listed_files().is_some() {
                // A picker leaves out of them what isn't of its type: the first may be none.
                usize::MAX
            } else {
                rank::FIRST_HITS
            },
            then: None,
        };
        self.tell_listing();
    }

    /// How many hits are asked for, and in which order.
    pub(super) const fn listing(&self) -> Listing {
        Listing {
            upto: self.search.asked.upto,
            sort: self.search.sort,
        }
    }

    /// Tells the walk what is listed. The index is told with each query.
    pub(super) fn tell_listing(&self) {
        if !self.search.global {
            self.search.service.list(self.listing());
        }
    }

    /// Items `drawn` of the list are being drawn: near its end, it goes on.
    pub(super) fn drew_items(&mut self, drawn: &Range<usize>, cx: &mut Context<Self>) {
        let on_its_way = |upto: usize| self.search.asked.upto > upto;
        let more = self.search.mode
            && self
                .search
                .results
                .as_ref()
                .is_some_and(|r| r.more && !on_its_way(r.listing.upto));
        if more && drawn.end + drawn.len() >= self.list_len() {
            self.list_upto(self.search.asked.upto.saturating_mul(2), cx);
        }
    }

    /// `then` is meant for every match: when not all are listed, the rest is asked for and `then`
    /// done with it. Returns whether that is so.
    pub(super) fn once_all_listed(&mut self, then: Then, cx: &mut Context<Self>) -> bool {
        let more = self.search.mode && self.search.results.as_ref().is_some_and(|r| r.more);
        if more {
            self.search.asked.then = Some(then);
            if self.search.asked.upto != usize::MAX {
                self.list_upto(usize::MAX, cx);
            }
        }
        more
    }

    fn list_upto(&mut self, upto: usize, cx: &mut Context<Self>) {
        self.search.asked.upto = upto;
        if self.search.global {
            self.query_more(cx);
        } else {
            self.tell_listing();
        }
    }

    /// Results came: what waited for all of them is done if these are.
    pub(super) fn all_listed(&mut self, cx: &mut Context<Self>) {
        let all = |r: &arke_core::SearchResults| r.listing.upto == usize::MAX || !r.more;
        if !self.search.results.as_ref().is_some_and(all) {
            return;
        }
        match self.search.asked.then.take() {
            Some(Then::SelectAll) => self.pick_all(arke_core::Selection::select_all),
            Some(Then::Invert) => self.pick_all(arke_core::Selection::invert),
            Some(Then::Last(landing)) => self.go_last(landing, cx),
            None => return,
        }
        cx.notify();
    }
}
