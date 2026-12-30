// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! How long ago something was, in words: "2 hours ago" for what happened ([`ago`]: the recent
//! files, the last check for updates), and "2 hours" for how old a file is ([`Age`]: the Details
//! view's Age column).

use std::time::{Duration, SystemTime};

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// A year of the calendar on average, and a twelfth of it.
const YEAR: u64 = 31_556_952;
const MONTH: u64 = YEAR / 12;

/// How old something is, in the largest unit it has one of. Days are 24 hours, not the
/// calendar's, so it needs no time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Age {
    /// Under a minute.
    JustNow,
    Minutes(usize),
    Hours(usize),
    Days(usize),
    Months(usize),
    Years(usize),
}

impl Age {
    /// What is `age` old, and how much older it gets before that reads differently.
    pub(crate) fn of(age: Duration) -> (Self, Duration) {
        let secs = age.as_secs();
        let (of, unit): (fn(usize) -> Self, u64) = match secs {
            s if s < MINUTE => {
                let left = Duration::from_secs(MINUTE).saturating_sub(age);
                return (Self::JustNow, left);
            }
            s if s < HOUR => (Self::Minutes, MINUTE),
            s if s < DAY => (Self::Hours, HOUR),
            s if s < MONTH => (Self::Days, DAY),
            s if s < YEAR => (Self::Months, MONTH),
            _ => (Self::Years, YEAR),
        };
        let count = secs / unit;
        let next = Duration::from_secs((count + 1) * unit);
        (
            of(usize::try_from(count).unwrap_or(usize::MAX)),
            next.saturating_sub(age),
        )
    }

    /// "8 minutes", "4 months".
    pub(crate) fn text(self) -> String {
        match self {
            Self::JustNow => t!("home.just_now"),
            Self::Minutes(n) => tn!("age.minutes", n),
            Self::Hours(n) => tn!("age.hours", n),
            Self::Days(n) => tn!("age.days", n),
            Self::Months(n) => tn!("age.months", n),
            Self::Years(n) => tn!("age.years", n),
        }
        .into_owned()
    }
}

/// How long ago something happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ago {
    JustNow,
    Minutes(usize),
    Hours(usize),
    Yesterday,
    Days(usize),
    /// A week or more (or in the future, clock skew): show the date.
    Date,
}

/// `then` relative to `now`. "Yesterday" means 24 to 48 hours, not the calendar day.
pub(crate) fn ago(now: SystemTime, then: SystemTime) -> Ago {
    let Ok(age) = now.duration_since(then) else {
        return Ago::Date;
    };
    match Age::of(age).0 {
        Age::JustNow => Ago::JustNow,
        Age::Minutes(n) => Ago::Minutes(n),
        Age::Hours(n) => Ago::Hours(n),
        Age::Days(1) => Ago::Yesterday,
        Age::Days(n) if n < 7 => Ago::Days(n),
        Age::Days(_) | Age::Months(_) | Age::Years(_) => Ago::Date,
    }
}

impl Ago {
    /// "8 minutes ago"; `None` where the date is shown.
    pub(crate) fn text(self) -> Option<String> {
        let text = match self {
            Self::JustNow => t!("home.just_now"),
            Self::Minutes(n) => tn!("home.minutes_ago", n),
            Self::Hours(n) => tn!("home.hours_ago", n),
            Self::Yesterday => t!("home.yesterday"),
            Self::Days(n) => tn!("home.days_ago", n),
            Self::Date => return None,
        };
        Some(text.into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_times_read_as_how_long_ago() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let before = |secs: u64| now - Duration::from_secs(secs);
        assert_eq!(ago(now, before(5)), Ago::JustNow);
        assert_eq!(ago(now, before(5 * 60 + 30)), Ago::Minutes(5));
        assert_eq!(ago(now, before(3 * 3600)), Ago::Hours(3));
        assert_eq!(ago(now, before(30 * 3600)), Ago::Yesterday);
        assert_eq!(ago(now, before(3 * 86_400)), Ago::Days(3));
        assert_eq!(ago(now, before(7 * 86_400 - 1)), Ago::Days(6));
        assert_eq!(ago(now, before(8 * 86_400)), Ago::Date);
        // Clock skew: a time in the future shows the date instead of "just now".
        assert_eq!(ago(now, now + Duration::from_secs(60)), Ago::Date);
    }

    /// The largest unit there is one of, and when the next one of it is full.
    #[test]
    fn an_age_reads_in_its_largest_unit() {
        let of = |secs: u64| Age::of(Duration::from_secs(secs));
        let left = Duration::from_secs;
        assert_eq!(of(0), (Age::JustNow, left(60)));
        assert_eq!(of(59), (Age::JustNow, left(1)));
        assert_eq!(of(8 * MINUTE + 20), (Age::Minutes(8), left(40)));
        assert_eq!(of(HOUR - 1), (Age::Minutes(59), left(1)));
        assert_eq!(of(5 * HOUR), (Age::Hours(5), left(HOUR)));
        assert_eq!(of(DAY), (Age::Days(1), left(DAY)));
        assert_eq!(of(30 * DAY).0, Age::Days(30));
        assert_eq!(of(31 * DAY).0, Age::Months(1));
        assert_eq!(of(364 * DAY).0, Age::Months(11));
        assert_eq!(of(YEAR).0, Age::Years(1));
        assert_eq!(of(30 * YEAR).0, Age::Years(30));
    }

    #[test]
    fn an_age_is_written_without_ago() {
        assert_eq!(Age::Minutes(1).text(), "1 minute");
        assert_eq!(Age::Minutes(8).text(), "8 minutes");
        assert_eq!(Age::Months(4).text(), "4 months");
        assert_eq!(Age::Years(2).text(), "2 years");
        assert_eq!(tn!("age.months", 4, locale = "zh-TW"), "4 個月");
    }
}
