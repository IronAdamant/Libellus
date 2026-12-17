//! How old a line is, and the brief's age settings.
//!
//! Every line of the brief ends in its age, such as `(5d)`: notes by their
//! `created` time, board tasks by their `updated` time (the last change),
//! projects by the newest change anywhere in them.
//!
//! Every setting is three days by default: in a swarm that moves the order
//! of work twice a day, a state, a project or a question no one touched for
//! three days is more likely stale than current. Each is a setting.

use crate::fsx;

/// Seconds in a day.
pub const DAY: i64 = 86_400;
/// Setting: a state note older than this many days is not shown as current.
/// 7 before 1.9.0.
pub const DEFAULT_STATE_DAYS: u64 = 3;
/// Setting: a `doing` task unchanged for this many days is marked stale.
pub const DEFAULT_DOING_DAYS: u64 = 3;
/// Setting: a project with no change anywhere in it for this many days is
/// shown as possibly stale, not as waiting work.
pub const DEFAULT_PROJECT_DAYS: u64 = 3;
/// Setting: an open question not asked or kept for this many days is put
/// back to its author: answer, drop or keep.
pub const DEFAULT_QUESTION_DAYS: u64 = 3;
/// Setting: an open question nobody answered or kept for this many days is
/// closed as "expired, unanswered" (never deleted; `keep` reopens it). A
/// field report saw open questions go from 83 to 160 in six days while the
/// means to close them went unused; a week leaves four days after the
/// three-day "answer, drop or keep" line.
pub const DEFAULT_EXPIRE_DAYS: u64 = 7;
/// Setting: a `doing` task with no change for this many days moves to
/// `blocked`, marked stalled (it was shown as stale from `doing_days`).
pub const DEFAULT_STALL_DAYS: u64 = 7;
/// Setting: an open project with no change anywhere in it for this many days
/// is archived (moved to `board/archive/`, restored with one `restore` op).
/// The same report saw a board still holding two orders of work a week after
/// the order changed.
pub const DEFAULT_ARCHIVE_DAYS: u64 = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub state_days: u64,
    pub doing_days: u64,
    pub project_days: u64,
    pub question_days: u64,
    /// 0: never.
    pub expire_days: u64,
    /// 0: never.
    pub stall_days: u64,
    /// 0: never.
    pub archive_days: u64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            state_days: DEFAULT_STATE_DAYS,
            doing_days: DEFAULT_DOING_DAYS,
            project_days: DEFAULT_PROJECT_DAYS,
            question_days: DEFAULT_QUESTION_DAYS,
            expire_days: DEFAULT_EXPIRE_DAYS,
            stall_days: DEFAULT_STALL_DAYS,
            archive_days: DEFAULT_ARCHIVE_DAYS,
        }
    }
}

impl Settings {
    /// `LIBELLUS_STATE_DAYS`, `LIBELLUS_DOING_DAYS`, `LIBELLUS_PROJECT_DAYS`
    /// and `LIBELLUS_QUESTION_DAYS` (whole days, above 0), else the defaults.
    /// `LIBELLUS_EXPIRE_DAYS`, `LIBELLUS_STALL_DAYS` and
    /// `LIBELLUS_ARCHIVE_DAYS` take whole days too, and 0 there means never.
    pub fn from_env() -> Settings {
        let num = |var: &str, default: u64| {
            std::env::var(var)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
                .min(36_500)
        };
        Settings {
            state_days: num("LIBELLUS_STATE_DAYS", DEFAULT_STATE_DAYS),
            doing_days: num("LIBELLUS_DOING_DAYS", DEFAULT_DOING_DAYS),
            project_days: num("LIBELLUS_PROJECT_DAYS", DEFAULT_PROJECT_DAYS),
            question_days: num("LIBELLUS_QUESTION_DAYS", DEFAULT_QUESTION_DAYS),
            expire_days: or_never("LIBELLUS_EXPIRE_DAYS", DEFAULT_EXPIRE_DAYS),
            stall_days: or_never("LIBELLUS_STALL_DAYS", DEFAULT_STALL_DAYS),
            archive_days: or_never("LIBELLUS_ARCHIVE_DAYS", DEFAULT_ARCHIVE_DAYS),
        }
    }
}

/// A whole number of days from `var`, 0 meaning never; the default when the
/// variable is unset or not a number.
fn or_never(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
        .min(36_500)
}

/// True when `ts` is `days` days or more before `now`; never for 0 days or
/// a value that is not a time.
pub fn past(ts: &str, now: i64, days: u64) -> bool {
    days > 0 && secs_since(ts, now).is_some_and(|s| s >= days as i64 * DAY)
}

/// Seconds from `ts` to `now`; 0 for a time ahead of the clock, `None` for
/// a value that is not a time.
pub fn secs_since(ts: &str, now: i64) -> Option<i64> {
    fsx::epoch_of(ts).map(|t| (now - t).max(0))
}

/// `45m`, `5h` or `3d`: whole minutes under an hour, hours under a day.
pub fn short(secs: i64) -> String {
    if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < DAY {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / DAY)
    }
}

/// The age of `ts` as `5d`, or `?` for a value that is not a time.
pub fn of(ts: &str, now: i64) -> String {
    secs_since(ts, now).map_or_else(|| "?".to_string(), short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_are_short() {
        let now = fsx::epoch_of("2026-12-09T12:00:00Z").unwrap();
        assert_eq!(of("2026-12-09T11:15:00Z", now), "45m");
        assert_eq!(of("2026-12-09T06:59:00Z", now), "5h");
        assert_eq!(of("2026-12-04T12:00:00Z", now), "5d");
        assert_eq!(of("2026-12-10T12:00:00Z", now), "0m");
        assert_eq!(of("yesterday", now), "?");
    }
}
