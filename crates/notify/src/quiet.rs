//! Quiet hours (Settings > Behavior): no banners and no sound inside a daily
//! window in this Mac's local time. The dock badge still updates. Pure: the
//! caller passes the local minute of the day, so every rule is unit-tested.
//!
//! - `start` is inclusive, `end` exclusive: 22:00-07:00 is quiet from 22:00
//!   up to 06:59 and loud again at 07:00.
//! - A window whose end is earlier than its start crosses midnight.
//! - `start == end` is an empty window (never quiet): a zero-length window is
//!   far more likely a half-edited setting than "mute all day".

/// Minutes in a day.
const DAY: u16 = 24 * 60;

/// A time of day, minute precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Clock(u16);

impl Clock {
    /// `None` unless `hour < 24` and `minute < 60`.
    pub fn new(hour: u8, minute: u8) -> Option<Self> {
        (hour < 24 && minute < 60).then(|| Self(u16::from(hour) * 60 + u16::from(minute)))
    }

    /// Minutes after midnight (0..1440); larger values wrap.
    pub fn from_minutes(m: u32) -> Self {
        Self((m % u32::from(DAY)) as u16)
    }

    /// `"HH:MM"` (also `"H:MM"`), as stored in preferences.json.
    pub fn parse(s: &str) -> Option<Self> {
        let (h, m) = s.trim().split_once(':')?;
        if h.is_empty() || h.len() > 2 || m.len() != 2 {
            return None;
        }
        let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
        if !digits(h) || !digits(m) {
            return None;
        }
        Self::new(h.parse().ok()?, m.parse().ok()?)
    }

    pub fn minutes(self) -> u16 {
        self.0
    }

    pub fn hour(self) -> u8 {
        (self.0 / 60) as u8
    }

    pub fn minute(self) -> u8 {
        (self.0 % 60) as u8
    }
}

impl std::fmt::Display for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}", self.hour(), self.minute())
    }
}

/// The quiet hours setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub enabled: bool,
    pub start: Clock,
    pub end: Clock,
}

/// The default window used when quiet hours are switched on.
pub const DEFAULT_START: Clock = Clock(22 * 60);
pub const DEFAULT_END: Clock = Clock(7 * 60);

impl Default for QuietHours {
    /// Off, with 22:00-07:00 ready for when it is switched on.
    fn default() -> Self {
        Self {
            enabled: false,
            start: DEFAULT_START,
            end: DEFAULT_END,
        }
    }
}

impl QuietHours {
    /// From the stored fields. A missing or invalid time falls back to its
    /// default, exactly like `Preferences::normalize`: the window Nod enforces
    /// is always the one Settings > Behavior shows and the agent receives.
    pub fn from_parts(enabled: bool, start: Option<&str>, end: Option<&str>) -> Self {
        Self {
            enabled,
            start: start.and_then(Clock::parse).unwrap_or(DEFAULT_START),
            end: end.and_then(Clock::parse).unwrap_or(DEFAULT_END),
        }
    }

    /// Whether `now` (local time of day) is inside the window.
    pub fn is_quiet(&self, now: Clock) -> bool {
        if !self.enabled || self.start == self.end {
            return false;
        }
        if self.start < self.end {
            self.start <= now && now < self.end
        } else {
            // Crosses midnight: from start to 24:00, then 00:00 to end.
            now >= self.start || now < self.end
        }
    }

    /// Minutes from `now` until the window ends (0 when not quiet). For a
    /// "Quiet until 07:00" hint and for tests.
    pub fn minutes_left(&self, now: Clock) -> u16 {
        if !self.is_quiet(now) {
            return 0;
        }
        (self.end.0 + DAY - now.0) % DAY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Clock {
        Clock::parse(s).unwrap()
    }

    fn qh(start: &str, end: &str) -> QuietHours {
        QuietHours {
            enabled: true,
            start: c(start),
            end: c(end),
        }
    }

    #[test]
    fn parse_and_display() {
        assert_eq!(c("22:00").minutes(), 1320);
        assert_eq!(c("7:05").to_string(), "07:05");
        assert_eq!(c(" 00:00 ").minutes(), 0);
        assert_eq!(c("23:59").minutes(), 1439);
        for bad in [
            "24:00", "12:60", "12", "12:5", "1:2:3", "ab:cd", "-1:00", "", "123:00",
        ] {
            assert_eq!(Clock::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Clock::from_minutes(1440 + 61), c("01:01"));
    }

    #[test]
    fn window_over_midnight() {
        let q = qh("22:00", "07:00");
        assert!(!q.is_quiet(c("21:59")));
        assert!(q.is_quiet(c("22:00")), "start is inclusive");
        assert!(q.is_quiet(c("23:59")));
        assert!(q.is_quiet(c("00:00")));
        assert!(q.is_quiet(c("06:59")));
        assert!(!q.is_quiet(c("07:00")), "end is exclusive");
        assert!(!q.is_quiet(c("12:00")));
    }

    #[test]
    fn window_within_one_day() {
        let q = qh("12:00", "13:30");
        assert!(!q.is_quiet(c("11:59")));
        assert!(q.is_quiet(c("12:00")));
        assert!(q.is_quiet(c("13:29")));
        assert!(!q.is_quiet(c("13:30")));
        assert!(!q.is_quiet(c("00:00")));
    }

    #[test]
    fn window_ending_or_starting_at_midnight() {
        let q = qh("20:00", "00:00");
        assert!(q.is_quiet(c("23:59")));
        assert!(!q.is_quiet(c("00:00")));
        let q = qh("00:00", "06:00");
        assert!(q.is_quiet(c("00:00")));
        assert!(!q.is_quiet(c("23:59")));
    }

    #[test]
    fn off_or_empty_is_never_quiet() {
        let mut q = qh("22:00", "07:00");
        q.enabled = false;
        assert!(!q.is_quiet(c("23:00")));
        let q = qh("09:00", "09:00");
        assert!((0..1440).all(|m| !q.is_quiet(Clock::from_minutes(m))));
        assert!(!QuietHours::default().is_quiet(c("23:00")));
    }

    #[test]
    fn minutes_left() {
        let q = qh("22:00", "07:00");
        assert_eq!(q.minutes_left(c("23:00")), 8 * 60);
        assert_eq!(q.minutes_left(c("06:59")), 1);
        assert_eq!(q.minutes_left(c("12:00")), 0);
    }

    #[test]
    fn from_stored_parts() {
        let q = QuietHours::from_parts(true, Some("22:30"), Some("06:15"));
        assert_eq!((q.start, q.end), (c("22:30"), c("06:15")));
        assert!(q.enabled);
        // Bug: one broken time turned quiet hours off here, while the saved
        // preferences (normalized) showed them on with the default time.
        let q = QuietHours::from_parts(true, Some("22:30"), Some("nope"));
        assert!(q.enabled);
        assert_eq!((q.start, q.end), (c("22:30"), DEFAULT_END));
        // Both missing: the default window.
        let q = QuietHours::from_parts(true, None, None);
        assert!(q.enabled && q.start == DEFAULT_START && q.end == DEFAULT_END);
        assert!(!QuietHours::from_parts(false, Some("22:00"), Some("07:00")).enabled);
    }
}
