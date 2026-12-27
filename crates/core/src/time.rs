// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Calendar and FILETIME arithmetic shared by every crate.
//!
//! The day-number functions are `const` integer math on purpose: sorting into date sections calls
//! them for every item, and a validating date type would make that slower. `jiff` (a dependency
//! anyway) is the reference in the tests. Everything off the hot path uses `jiff` directly.

use std::time::{Duration, SystemTime};

/// 100 ns ticks from 1601-01-01 (the FILETIME epoch) to 1970-01-01.
pub const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// Seconds from 1601-01-01 to 1970-01-01.
pub const UNIX_EPOCH_SECS: u64 = UNIX_EPOCH_TICKS / TICKS_PER_SEC;

/// FILETIME ticks in a second.
const TICKS_PER_SEC: u64 = 10_000_000;

/// Civil date to days since 1970-01-01 (proleptic Gregorian).
#[must_use]
pub const fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Days since 1970-01-01 to the civil date `(year, month, day)`.
#[must_use]
pub const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// A FILETIME (100 ns ticks since 1601, UTC) as a `SystemTime`, the way std converts it, so the
/// result compares equal to `Metadata::modified()` of the same entry. `None` when out of range.
#[must_use]
pub fn system_time_from_filetime(ticks: u64) -> Option<SystemTime> {
    let to_duration = |n: u64| {
        Duration::new(
            n / TICKS_PER_SEC,
            u32::try_from((n % TICKS_PER_SEC) * 100).unwrap_or(0),
        )
    };
    if ticks >= UNIX_EPOCH_TICKS {
        SystemTime::UNIX_EPOCH.checked_add(to_duration(ticks - UNIX_EPOCH_TICKS))
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(to_duration(UNIX_EPOCH_TICKS - ticks))
    }
}

/// A `SystemTime` as FILETIME ticks (100 ns since 1601, UTC). `None` before 1601 or past the
/// range of 64 bits.
#[must_use]
pub fn filetime_from_system_time(time: SystemTime) -> Option<u64> {
    let ticks = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => UNIX_EPOCH_TICKS.checked_add(u64::try_from(after.as_nanos() / 100).ok()?)?,
        Err(before) => {
            UNIX_EPOCH_TICKS.checked_sub(u64::try_from(before.duration().as_nanos() / 100).ok()?)?
        }
    };
    Some(ticks)
}

/// Seconds in a day.
const DAY: i64 = 86_400;

/// The local time zone: how far local time is ahead of UTC, at any time (#3110). Where the clocks
/// change with the season, a file of the summer has the summer's offset in winter too.
#[derive(Clone, Copy, Debug)]
pub struct Zone {
    /// The offset now, in seconds.
    now: i64,
    /// Tells the offset at a time (Unix seconds); `None` where it is always `now`.
    at: Option<fn(i64) -> i64>,
}

impl Zone {
    /// A zone whose clocks never change, `offset` seconds ahead of UTC.
    #[must_use]
    pub const fn fixed(offset: i64) -> Self {
        Self {
            now: offset,
            at: None,
        }
    }

    /// The system's zone: `now` ahead of UTC today, and `at` tells the offset at any time.
    #[must_use]
    pub const fn local(now: i64, at: fn(i64) -> i64) -> Self {
        Self { now, at: Some(at) }
    }

    /// The offset now, in seconds.
    #[must_use]
    pub const fn now(self) -> i64 {
        self.now
    }

    /// The offset at `secs` (Unix seconds).
    #[must_use]
    pub fn at(self, secs: i64) -> i64 {
        self.at.map_or(self.now, |at| at(secs))
    }

    /// The local day `secs` is on (days since 1970-01-01).
    #[must_use]
    pub fn day_of(self, secs: i64) -> i64 {
        (secs + self.at(secs)).div_euclid(DAY)
    }

    /// When the local day `day` begins, in Unix seconds. Midnight, or what the clocks show in its
    /// place on a day they skip it; the first one where they show it twice.
    #[must_use]
    pub fn start_of(self, day: i64) -> i64 {
        let midnight = day * DAY;
        let around = midnight - self.now;
        let before = self.at(around - DAY);
        let start = midnight - before;
        if self.at(start - 1) == before && self.day_of(start) == day {
            start
        } else {
            midnight - self.at(around + DAY)
        }
    }
}

/// UTC.
impl Default for Zone {
    fn default() -> Self {
        Self::fixed(0)
    }
}

/// The same offsets: one process has one local zone, so two of them differ by today's offset.
impl PartialEq for Zone {
    fn eq(&self, other: &Self) -> bool {
        self.now == other.now && self.at.is_some() == other.at.is_some()
    }
}

impl Eq for Zone {}

impl std::hash::Hash for Zone {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.now.hash(state);
        self.at.is_some().hash(state);
    }
}

/// When a zone's clocks changed, and to what: read from the system once, since a list is put into
/// date groups item by item and asking the system for each would be slow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneChanges {
    /// From when (Unix seconds) which offset holds, earliest first. Never empty.
    changes: Vec<(i64, i64)>,
    /// How far they were read.
    until: i64,
}

impl ZoneChanges {
    /// Reads the changes from 1970 to `until` with `at`, which tells the offset at a time.
    #[must_use]
    pub fn read(until: i64, at: impl Fn(i64) -> i64) -> Self {
        // Shorter than any season: a zone that suspends its summer time does so for a month.
        const STEP: i64 = 14 * DAY;
        let mut changes = vec![(i64::MIN, at(0))];
        let (mut from, mut offset) = (0, at(0));
        while from < until {
            let to = from + STEP;
            let next = at(to);
            if next != offset {
                let (mut old, mut new) = (from, to);
                while new - old > 1 {
                    let middle = old + (new - old) / 2;
                    if at(middle) == offset {
                        old = middle;
                    } else {
                        new = middle;
                    }
                }
                changes.push((new, next));
                offset = next;
            }
            from = to;
        }
        Self {
            changes,
            until: from,
        }
    }

    /// Whether the clocks ever changed.
    #[must_use]
    pub const fn any(&self) -> bool {
        self.changes.len() > 1
    }

    /// The offset at `secs`; `None` past what was read.
    #[must_use]
    pub fn at(&self, secs: i64) -> Option<i64> {
        if secs > self.until {
            return None;
        }
        let next = self.changes.partition_point(|&(from, _)| from <= secs);
        self.changes.get(next.checked_sub(1)?).map(|&(_, off)| off)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Vienna's offset: summer time from the last Sunday of March to that of October, 01:00 UTC.
    pub(crate) fn vienna(secs: i64) -> i64 {
        let (year, ..) = civil_from_days(secs.div_euclid(DAY));
        let last_sunday = |month| {
            let last = days_from_civil(year, month, 31);
            (last - (last + 4).rem_euclid(7)) * DAY + 3600
        };
        if (last_sunday(3)..last_sunday(10)).contains(&secs) {
            7200
        } else {
            3600
        }
    }

    /// Clocks that change at midnight: to 01:00 on 2 March 1970, back to 23:00 on 2 October.
    fn at_midnight(secs: i64) -> i64 {
        let spring = days_from_civil(1970, 3, 2) * DAY;
        let autumn = days_from_civil(1970, 10, 2) * DAY - 3600;
        if (spring..autumn).contains(&secs) {
            3600
        } else {
            0
        }
    }

    /// #3110: a day is the local one of its own season, whatever the season now.
    #[test]
    fn a_day_has_its_own_seasons_offset() {
        let winter = Zone::local(3600, vienna);
        let summer = Zone::local(7200, vienna);
        for zone in [winter, summer] {
            for (y, m, d, offset) in [
                (2026, 7, 1, 7200),
                (2026, 12, 27, 3600),
                // The days the clocks change, and those after.
                (2026, 3, 29, 3600),
                (2026, 3, 30, 7200),
                (2026, 10, 25, 7200),
                (2026, 10, 26, 3600),
            ] {
                let day = days_from_civil(y, m, d);
                assert_eq!(zone.start_of(day), day * DAY - offset, "{y}-{m}-{d}");
            }
        }
        let fixed = Zone::fixed(8 * 3600);
        assert_eq!(fixed.start_of(10), 10 * DAY - 8 * 3600);
        assert_eq!(fixed.day_of(fixed.start_of(10) - 1), 9);
    }

    /// Every day begins where the one before it ends, also where midnight is skipped or comes
    /// twice.
    #[test]
    fn days_follow_one_another() {
        for zone in [
            Zone::local(0, at_midnight),
            Zone::local(3600, at_midnight),
            Zone::local(3600, vienna),
        ] {
            for day in 1..730 {
                let start = zone.start_of(day);
                assert_eq!(zone.day_of(start), day);
                assert!(zone.day_of(start - 1) < day, "day {day} begins earlier");
            }
        }
    }

    #[test]
    fn a_zones_changes_are_read_once() {
        let until = days_from_civil(2028, 1, 1) * DAY;
        let read = ZoneChanges::read(until, vienna);
        assert_eq!(read.changes.len(), 1 + 2 * 58);
        let mut secs = 0;
        while secs < until {
            assert_eq!(read.at(secs), Some(vienna(secs)), "{secs}");
            secs += 7 * 3600 + 11;
        }
        for &(at, _) in &read.changes[1..] {
            assert_eq!(read.at(at - 1), Some(vienna(at - 1)));
            assert_eq!(read.at(at), Some(vienna(at)));
        }
        assert_eq!(read.at(-DAY), Some(3600));
        assert_eq!(read.at(until + 15 * DAY), None);
        assert_eq!(ZoneChanges::read(until, |_| 60).changes, [(i64::MIN, 60)]);
    }

    /// The integer math agrees with jiff over several centuries, around leap days included.
    #[test]
    fn day_numbers_agree_with_jiff() {
        let mut date = jiff::civil::date(1600, 1, 1);
        let last = jiff::civil::date(2400, 12, 31);
        let epoch = jiff::civil::date(1970, 1, 1);
        while date <= last {
            let days = i64::from(date.since(epoch).map_or(0, |s| s.get_days()));
            let (y, m, d) = (
                i64::from(date.year()),
                i64::from(date.month()),
                i64::from(date.day()),
            );
            assert_eq!(days_from_civil(y, m, d), days, "{date}");
            assert_eq!(civil_from_days(days), (y, m, d), "{date}");
            date = date.tomorrow().unwrap();
        }
    }

    #[test]
    fn the_epoch_is_day_zero() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn file_times_round_trip() {
        let t = SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_700);
        let ticks = filetime_from_system_time(t).unwrap();
        assert_eq!(
            ticks,
            UNIX_EPOCH_TICKS + 1_700_000_000 * TICKS_PER_SEC + 1_234_567
        );
        assert_eq!(system_time_from_filetime(ticks), Some(t));
        assert_eq!(
            system_time_from_filetime(UNIX_EPOCH_TICKS),
            Some(SystemTime::UNIX_EPOCH)
        );
        // Before 1970 still converts, like std.
        let before = system_time_from_filetime(UNIX_EPOCH_TICKS - TICKS_PER_SEC).unwrap();
        assert_eq!(before, SystemTime::UNIX_EPOCH - Duration::from_secs(1));
        assert_eq!(
            filetime_from_system_time(before),
            Some(UNIX_EPOCH_TICKS - TICKS_PER_SEC)
        );
    }
}
