//! Day and week windows in local time.
//!
//! Every boundary is a local midnight converted to UTC on its own, so a window
//! that spans a daylight-saving change is 23 or 25 hours long, as the user
//! sees it on the wall clock.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use daily_core::Window;

/// The first instant of `date` in `tz`, as UTC.
///
/// When midnight does not exist (a DST gap at 00:00 in a few zones), the
/// first valid instant after it is used.
pub fn midnight_in<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> DateTime<Utc> {
    let mut t = date.and_time(NaiveTime::MIN);
    // A DST gap is at most a few hours; probe in 30-minute steps.
    for _ in 0..8 {
        if let Some(dt) = tz.from_local_datetime(&t).earliest() {
            return dt.with_timezone(&Utc);
        }
        t += Duration::minutes(30);
    }
    // Unreachable for real time zones; fall back to UTC midnight.
    Utc.from_utc_datetime(&date.and_time(NaiveTime::MIN))
}

/// `[from, to)` covering `days` whole local days starting at `first`.
pub fn days_in<Tz: TimeZone>(first: NaiveDate, days: u32, tz: &Tz) -> Window {
    let last = first + Duration::days(i64::from(days.max(1)));
    Window {
        from: midnight_in(first, tz),
        to: midnight_in(last, tz),
    }
}

/// One local day.
pub fn day_in<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> Window {
    days_in(date, 1, tz)
}

/// The ISO week (Monday to Sunday) that contains `date`.
pub fn week_in<Tz: TimeZone>(date: NaiveDate, tz: &Tz) -> Window {
    days_in(week_start(date), 7, tz)
}

/// The Monday of the ISO week that contains `date`.
pub fn week_start(date: NaiveDate) -> NaiveDate {
    date - Duration::days(i64::from(date.weekday().num_days_from_monday()))
}

/// One day in the system time zone.
pub fn day(date: NaiveDate) -> Window {
    day_in(date, &Local)
}

/// The ISO week containing `date`, in the system time zone.
pub fn week(date: NaiveDate) -> Window {
    week_in(date, &Local)
}

/// The window the overview shows: today and tomorrow (local midnight to midnight + 2 days).
pub fn today_and_tomorrow(now: DateTime<Local>) -> Window {
    days_in(now.date_naive(), 2, &Local)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn day_is_local_midnight_to_midnight() {
        let cet = FixedOffset::east_opt(3600).unwrap();
        let w = day_in(d(2026, 12, 8), &cet);
        assert_eq!(w.from.to_rfc3339(), "2026-12-07T23:00:00+00:00");
        assert_eq!(w.to - w.from, Duration::hours(24));
    }

    #[test]
    fn week_starts_on_monday() {
        let utc = Utc;
        // 2026-12-10 is a Thursday; its week starts Monday 2026-12-07.
        let w = week_in(d(2026, 12, 10), &utc);
        assert_eq!(w.from.date_naive(), d(2026, 12, 7));
        assert_eq!(w.to.date_naive(), d(2026, 12, 14));
        assert_eq!(week_start(d(2026, 12, 7)), d(2026, 12, 7));
        assert_eq!(week_start(d(2026, 12, 13)), d(2026, 12, 7));
    }

    #[test]
    fn zero_days_means_one() {
        let w = days_in(d(2026, 1, 1), 0, &Utc);
        assert_eq!(w.to - w.from, Duration::days(1));
    }

    #[test]
    fn overview_window_is_two_days() {
        let w = today_and_tomorrow(Local::now());
        let len = w.to - w.from;
        // 48 h, or 47/49 h across a DST change.
        assert!((Duration::hours(47)..=Duration::hours(49)).contains(&len));
    }
}
